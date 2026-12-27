//! The options of a session, with the fake agent of `../fake_agent/`.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    AgentSpec, Content, News, OptionId, OptionValue, Options, SessionKey, SessionOption,
    SessionState, Sessions, SignedIn,
};

const WAIT: Duration = Duration::from_secs(20);

struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    key: SessionKey,
}

/// A list of an agent, whose values have their id as a name.
fn list(id: &str, current: &str, values: &[&str]) -> Value {
    let values: Vec<_> = values
        .iter()
        .map(|it| json!({"value": it, "name": it}))
        .collect();
    json!({"id": id, "name": id, "type": "select", "currentValue": current, "options": values})
}

fn modes(current: &str) -> Value {
    let mode = |id: &str| json!({"id": id, "name": format!("The {id}")});
    json!({"currentModeId": current, "availableModes": [mode("ask"), mode("code"), mode("plan")]})
}

fn config(id: &str) -> OptionId {
    OptionId::Config(id.into())
}

/// The fake agent with a session that has these options.
fn connect(options: &Value, more: &[&str]) -> Owner {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let options = format!("--options={options}");
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args: std::iter::once(&*options)
            .chain(more.iter().copied())
            .map(str::to_string)
            .collect(),
        cwd: folder.clone(),
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let started = Sessions::start(&spec, move |news| drop(sender.send(news)));
    let mut sessions = started.expect("the fake agent starts");
    let key = sessions.create(&folder);
    assert_eq!(sessions.get(key).unwrap().options().iter().count(), 0);
    let mut owner = Owner {
        sessions,
        news,
        key,
    };
    owner.until_idle();
    owner
}

impl Owner {
    fn receive(&mut self) {
        let news = self.news.recv_timeout(WAIT).expect("the agent does it");
        self.sessions.receive(news);
    }

    fn until_idle(&mut self) {
        while self.sessions.get(self.key).unwrap().state() != SessionState::Idle {
            self.receive();
        }
    }

    fn options(&self) -> &Options {
        self.sessions.get(self.key).unwrap().options()
    }

    /// Each option as `id: value`, with a sign when another was asked for, and of the news.
    fn shown(&self) -> String {
        let name = |id: &OptionId| match id {
            OptionId::Config(id) => id.clone(),
            OptionId::Modes => "modes".into(),
        };
        let options = self.options().iter().map(|it| {
            let asked = self.options().asked(&it.id);
            let asked = asked.map(|it| format!("({})", it.id));
            format!(
                "{}: {}{}",
                name(&it.id),
                it.current,
                asked.unwrap_or_default()
            )
        });
        let news = self.options().news().iter();
        let news = news.map(|it| {
            let meanwhile = it.meanwhile.as_ref().map(|it| format!("({})-", it.id));
            let to = it.to.as_ref().map_or("gone", |it| &it.id);
            let meanwhile = meanwhile.unwrap_or_default();
            format!("{}! {}-{meanwhile}{to}", name(&it.id), it.from.id)
        });
        let refusal = self.options().refusal().map(|it| {
            let why = it.error.as_ref().map(|it| it.message.clone());
            format!("no {}: {why:?}", it.value.id)
        });
        let all: Vec<_> = options.chain(news).chain(refusal).collect();
        all.join(", ")
    }

    fn ask(&mut self, id: &OptionId, value: &str) -> bool {
        self.sessions.set_option(self.key, id, value)
    }

    /// Asks for a value, and waits for the answer.
    fn set(&mut self, id: &OptionId, value: &str) -> String {
        assert!(self.ask(id, value), "{value} is not asked for");
        while self.options().asked(id).is_some() {
            self.receive();
        }
        self.shown()
    }

    fn run(&mut self, script: &str) -> String {
        let content = vec![Content::Text(script.into())];
        assert!(self.sessions.prompt(self.key, content));
        self.until_idle();
        self.shown()
    }

    fn update(&mut self, update: &Value) -> String {
        self.run(&format!("update {update}"))
    }
}

#[test]
fn an_option_is_as_the_agent_says_and_not_as_it_was_asked_for() {
    let options = json!({"configOptions": [
        list("model", "small", &["small", "big"]),
        list("effort", "high", &["low", "high"]),
        {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": false},
        {"id": "new", "name": "New", "type": "slider", "currentValue": 3},
    ]});
    let then = json!([list("effort", "most", &["least", "most"])]);
    let mut owner = connect(&options, &[&format!("--then={then}")]);
    assert_eq!(owner.shown(), "model: small, effort: high, fast: false");
    let id = config("model");
    // What it has, what it does not, and an option that it does not have.
    assert!(!owner.ask(&id, "small") && !owner.ask(&id, "other"));
    assert!(!owner.ask(&config("new"), "3") && !owner.ask(&OptionId::Modes, "ask"));

    assert!(owner.ask(&id, "big"));
    assert_eq!(
        owner.shown(),
        "model: small(big), effort: high, fast: false"
    );
    assert!(!owner.ask(&id, "big"), "it is asked for already");
    while owner.options().asked(&id).is_some() {
        owner.receive();
    }
    // Another model has other efforts, which is said.
    let expected = "model: big, effort: most, fast: false, effort! high-most";
    assert_eq!(owner.shown(), expected);
    let set = owner.set(&config("fast"), SessionOption::ON);
    assert_eq!(
        set,
        "model: big, effort: most, fast: true, effort! high-most"
    );
    // The next prompt is written with that in view.
    let said = owner.run("say hi");
    assert_eq!(said, "model: big, effort: most, fast: true");

    // The agent changes one by itself, and changes it back, also while it works.
    let update = |model: &str| {
        let options = [list("model", model, &["small", "big"])];
        json!({"sessionUpdate": "config_option_update", "configOptions": options})
    };
    let said = owner.update(&update("small"));
    assert_eq!(said, "model: small, model! big-small");
    let both = format!("update {}\nupdate {}", update("big"), update("small"));
    assert_eq!(owner.run(&both), "model: small");
    // An answer has all of them again.
    let all = "model: big, effort: most, fast: true";
    assert_eq!(owner.set(&id, "big"), all);
    // An update without a list says nothing.
    let nothing = json!({"sessionUpdate": "config_option_update"});
    assert_eq!(owner.update(&nothing), all);
    let none = json!({"sessionUpdate": "config_option_update", "configOptions": []});
    assert_eq!(owner.update(&none), "");
}

#[test]
fn what_is_refused_stays_as_it_was_and_is_said() {
    let options =
        json!({"configOptions": [list("model", "a", &["a", "b"])], "modes": modes("ask")});
    let model = config("model");
    let why = "Some(\"not\\u{202e} now\")";
    for (how, id, value, expected) in [
        (
            "refuse",
            &model,
            "b",
            format!("model: a, modes: ask, no b: {why}"),
        ),
        (
            "refuse",
            &OptionId::Modes,
            "code",
            format!("model: a, modes: ask, no code: {why}"),
        ),
        (
            "ignore",
            &model,
            "b",
            "model: a, modes: ask, no b: None".into(),
        ),
        ("bare", &model, "b", "model: b, modes: ask".into()),
        (
            "bare",
            &OptionId::Modes,
            "code",
            "model: a, modes: code".into(),
        ),
    ] {
        let mut owner = connect(&options, &[&format!("--set={how}")]);
        assert_eq!(owner.set(id, value), expected, "{how}");
        owner.sessions.forget_option_news(owner.key);
        assert!(owner.options().refusal().is_none());
    }
    // It said that it took another, and then that it had done it, which is what counts.
    let mut owner = connect(&json!({"modes": modes("plan")}), &["--set=fallback"]);
    let said = owner.set(&OptionId::Modes, "code");
    assert_eq!(said, "modes: code, modes! plan-(ask)-code");
}

#[test]
fn a_late_answer_and_one_that_is_crossed_leave_what_was_said_last() {
    let options = json!({"configOptions": [list("model", "a", &["a", "b", "c"])],
        "modes": modes("ask")});
    let mut owner = connect(&options, &["--set=hold"]);
    let model = config("model");
    assert!(owner.ask(&model, "b") && owner.ask(&OptionId::Modes, "code"));
    assert_eq!(owner.run("say hi"), "model: a(b), modes: ask(code)");
    // Another choice does not wait for the first, and one can go back to what it is.
    assert!(owner.ask(&model, "a") && owner.ask(&OptionId::Modes, "plan"));
    assert_eq!(owner.shown(), "model: a(a), modes: ask(plan)");
    assert_eq!(owner.run("settle"), "model: a, modes: plan");

    // The agent changes the mode before it hears of the wish: that is said, and then the wish.
    assert!(owner.ask(&OptionId::Modes, "code"));
    let itself = json!({"sessionUpdate": "current_mode_update", "currentModeId": "ask"});
    let said = owner.update(&itself);
    assert_eq!(said, "model: a, modes: ask(code), modes! plan-ask");

    // One that is over is asked for nothing, and what was asked for is not held against it.
    let session = owner.sessions.close(owner.key).unwrap();
    assert_eq!(session.options().iter().count(), 2);
    assert!(!owner.ask(&model, "b"));
}

#[test]
fn the_mode_is_shown_once_whatever_form_it_has() {
    let mode = |category: &str| {
        let mut mode = list("how", "ask", &["ask", "code", "plan"]);
        mode["category"] = category.into();
        mode
    };
    let model = list("model", "a", &["a"]);
    for (options, expected) in [
        (json!({}), ""),
        (json!({"configOptions": null, "modes": null}), ""),
        (json!({"modes": modes("code")}), "modes: code"),
        (
            json!({"configOptions": [], "modes": modes("code")}),
            "modes: code",
        ),
        (
            json!({"configOptions": [mode("mode")], "modes": modes("code")}),
            "how: ask",
        ),
        // It does not say that it is the mode.
        (
            json!({"configOptions": [mode("_x")], "modes": modes("code")}),
            "how: ask",
        ),
        // The same mode, with other values.
        (
            json!({"configOptions": [{"id": "m", "name": "M", "category": "mode", "type": "select",
                "currentValue": "x", "options": [{"value": "x", "name": "X"}]}],
                "modes": modes("code")}),
            "m: x",
        ),
        // The protocol would have it left out here, and nobody would see it.
        (
            json!({"configOptions": [model], "modes": modes("code")}),
            "model: a, modes: code",
        ),
    ] {
        let owner = connect(&options, &[]);
        assert_eq!(owner.shown(), expected, "{options}");
        // It is known for the mode, also where it does not say it.
        let modes = owner.options().iter().filter(|it| it.is_mode);
        let is_one = !["", "model: a"].contains(&expected);
        assert_eq!(modes.count(), usize::from(is_one), "{options}");
    }
}

#[test]
fn an_option_is_read_with_its_groups_and_what_is_wrong_is_left_out() {
    let long = "x".repeat(600_000);
    let value = |id: &str| json!({"value": id, "name": id});
    let options = json!({"configOptions": [
        {"id": "model", "name": "Model", "description": "Which", "type": "select",
            "currentValue": "gone", "options": [
                {"group": "g", "name": "Good", "options": [
                    {"value": "a", "name": "A", "description": "The first"},
                    {"name": "it has no value"}, {"value": "b"}]},
                {"value": "a", "name": "In disguise"}, value("c")]},
        {"id": "model", "name": "Another", "type": "boolean", "currentValue": true},
        {"name": "No id", "type": "boolean", "currentValue": true},
        {"id": "no-value", "name": "x", "type": "select", "options": []},
        "nothing",
        {"id": "big", "name": "Big", "type": "select", "currentValue": "a",
            "options": [value(&long), value("a")]},
        list("small", "a", &["a", "b"]),
    ]});
    // Too long for an argument.
    let update = |options: &Value| {
        let options = &options["configOptions"];
        json!({"sessionUpdate": "config_option_update", "configOptions": options})
    };
    let mut owner = connect(&json!({"modes": modes("ask")}), &[]);
    let said = owner.update(&update(&options));
    assert_eq!(said, "model: gone, big: a, small: a, modes: ask");
    let model = owner.options().get(&config("model")).unwrap();
    let value =
        |id: &str, name: &str, description: Option<&str>, group: Option<&str>| OptionValue {
            id: id.into(),
            name: name.into(),
            description: description.map(Into::into),
            group: group.map(Into::into),
        };
    let expected = [
        value("a", "A", Some("The first"), Some("Good")),
        value("b", "b", None, Some("Good")),
        value("c", "c", None, None),
    ];
    assert_eq!(model.values, expected);
    assert_eq!(model.value(), value("gone", "gone", None, None));
    let big = owner.options().get(&config("big")).unwrap();
    assert_eq!((big.values.len(), big.left_out), (1, 1));
    assert!(!owner.options().is_cut());

    let many: Vec<_> = (0..60)
        .map(|it| list(&it.to_string(), "a", &["a"]))
        .collect();
    owner.update(&update(&json!({"configOptions": many})));
    assert_eq!(owner.options().iter().count(), 51, "with the modes");
    assert!(owner.options().is_cut());
    let large = [
        list(&"x".repeat(2_000_000), "a", &[]),
        list("next", "a", &["b"]),
    ];
    let said = owner.update(&update(&json!({"configOptions": large})));
    assert_eq!((&*said, owner.options().is_cut()), ("modes: ask", true));
}

fn is_in_mode(id: &str) -> Value {
    json!({"sessionUpdate": "current_mode_update", "currentModeId": id})
}

/// An option that is the mode.
fn mode(current: &str) -> Value {
    let mut mode = list("mode", current, &["ask", "code", "plan"]);
    mode["category"] = "mode".into();
    mode
}

fn has(options: &[Value]) -> Value {
    json!({"sessionUpdate": "config_option_update", "configOptions": options})
}

#[test]
fn a_mode_that_the_agent_says_it_took_is_the_one_that_is_on() {
    // It says another before it hears of the wish, does that, and says only that it was done.
    let mut owner = connect(&json!({"modes": modes("ask")}), &["--set=hold"]);
    assert!(owner.ask(&OptionId::Modes, "plan"));
    let said = owner.update(&is_in_mode("code"));
    assert_eq!(said, "modes: code(plan), modes! ask-code");
    // The next prompt puts that away.
    assert_eq!(owner.run("settle"), "modes: plan");
    assert!(owner.ask(&OptionId::Modes, "code"));
    let both = format!("update {}\nsettle", is_in_mode("ask"));
    assert_eq!(owner.run(&both), "modes: code, modes! plan-(ask)-code");
    // Also when that is what it was before, as the user may have seen the wish refused by it.
    for options in [
        json!({"modes": modes("code")}),
        json!({"configOptions": [mode("code")]}),
    ] {
        let mut owner = connect(&options, &["--set=hold"]);
        let id = owner.options().iter().next().unwrap().id.clone();
        assert!(owner.ask(&id, "ask"));
        let still = format!("update {}\nsettle", is_in_mode("code"));
        let said = owner.run(&still);
        assert!(said.ends_with("! code-(code)-ask"), "{said}");
        assert!(owner.options().refusal().is_none());
    }
    // What is said of the options in between is of no mode.
    let options =
        json!({"configOptions": [list("model", "a", &["a", "b"])], "modes": modes("ask")});
    let mut owner = connect(&options, &["--set=hold"]);
    assert!(owner.ask(&OptionId::Modes, "plan"));
    let model = has(&[list("model", "b", &["a", "b"])]);
    let said = owner.run(&format!("update {model}\nsettle"));
    assert_eq!(said, "model: b, modes: plan, model! a-b");

    // Two quick changes are no news, whether the agent tells of them or not.
    for how in ["", "tell"] {
        let set = format!("--set={how}");
        let mut owner = connect(&json!({"modes": modes("ask")}), &[&set]);
        assert!(owner.ask(&OptionId::Modes, "code") && owner.ask(&OptionId::Modes, "plan"));
        while owner.options().asked(&OptionId::Modes).is_some() {
            owner.receive();
            assert!(owner.options().refusal().is_none());
        }
        // Until the last of what it tells has come.
        if how == "tell" {
            while owner.shown() != "modes: plan" {
                owner.receive();
            }
            owner.receive();
        }
        assert_eq!(owner.shown(), "modes: plan");
    }
}

#[test]
fn a_mode_is_followed_from_one_form_to_the_other() {
    let model = || list("model", "a", &["a"]);
    let options = json!({"configOptions": [mode("ask"), model()], "modes": modes("ask")});
    let mut owner = connect(&options, &[]);
    // Only the older form is told, by the id, by the name, and by neither.
    let said = owner.update(&is_in_mode("code"));
    assert_eq!(said, "mode: code, model: a, mode! ask-code");
    let mut named = mode("code");
    named["options"][2] = json!({"value": "p", "name": "The plan"});
    owner.update(&has(&[named, model()]));
    let said = owner.update(&is_in_mode("plan"));
    assert_eq!(said, "mode: p, model: a, mode! code-p");
    let said = owner.update(&is_in_mode("other"));
    assert_eq!(said, "mode: other, model: a, mode! p-other");
    // It is so after the next prompt too, and the one before can be asked for.
    assert_eq!(owner.run("say on"), "mode: other, model: a");
    assert!(owner.ask(&config("mode"), "p"));
    owner.receive();
    assert_eq!(owner.shown(), "mode: p, model: a");
    // The option goes: the modes are shown, with what it said last.
    owner.update(&has(&[mode("code"), model()]));
    assert_eq!(owner.update(&has(&[model()])), "model: a, modes: code");
    let said = owner.update(&has(&[mode("plan"), model()]));
    assert_eq!(said, "mode: plan, model: a, mode! code-plan");

    // One that is not given any more in any form is said, and what it is when it is back.
    let mut owner = connect(&json!({"configOptions": [mode("ask"), model()]}), &[]);
    let gone = owner.update(&has(&[model()]));
    assert_eq!(gone, "model: a, mode! ask-gone");
    let back = |mode: Value| format!("update {}\nupdate {}", has(&[]), has(&[mode]));
    owner.update(&has(&[mode("ask")]));
    assert_eq!(owner.run(&back(mode("code"))), "mode: code, mode! ask-code");
    assert_eq!(owner.run(&back(mode("code"))), "mode: code");
}

#[test]
fn a_refusal_is_of_the_last_wish_and_can_be_for_signing_in() {
    let options = json!({"modes": modes("ask")});
    let mut owner = connect(&options, &["--set=refuse"]);
    assert!(owner.ask(&OptionId::Modes, "code") && owner.ask(&OptionId::Modes, "plan"));
    owner.receive();
    assert_eq!(owner.shown(), "modes: ask(plan)");
    owner.receive();
    let why = "Some(\"not\\u{202e} now\")";
    assert_eq!(owner.shown(), format!("modes: ask, no plan: {why}"));

    let mut owner = connect(&options, &["--set=sign-in"]);
    owner.set(&OptionId::Modes, "code");
    assert_eq!(owner.sessions.auth().said(), SignedIn::No);
}
