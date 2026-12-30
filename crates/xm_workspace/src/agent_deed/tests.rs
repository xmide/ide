use std::cell::RefCell;

use serde_json::json;
use xm_agents::{SessionKey, Tool, ToolSet};

use super::*;
use crate::agent_tools::LentSet;

/// A set that is there only for a test, whose tools do what that says.
#[derive(Default)]
pub(crate) struct OfTest {
    /// What each would do now, or why not.
    pub plan: Option<Result<Vec<Step>, String>>,
    /// What was done, by its commands.
    pub done: Vec<String>,
}

thread_local! {
    /// Each test has a thread of its own.
    static OF_TEST: RefCell<OfTest> = RefCell::default();
}

pub(crate) fn of_test<R>(with: impl FnOnce(&mut OfTest) -> R) -> R {
    OF_TEST.with_borrow_mut(with)
}

pub(crate) fn step(name: &str, command: &str) -> Step {
    let mut words = command.split(' ').map(str::to_owned);
    Step {
        kind: "The run configuration",
        place: Place {
            owner: "acme".into(),
            root: "/work".into(),
            id: name.into(),
        },
        name: name.into(),
        program: words.next().unwrap(),
        args: words.collect(),
        folder: "/work/site".into(),
        variables: Vec::new(),
    }
}

/// The set of the test before `sets`, if it has one: the fake agent uses the first.
pub(crate) fn with_those_of_a_test(mut sets: Vec<LentSet>) -> Vec<LentSet> {
    if of_test(|it| it.plan.is_none()) {
        return sets;
    }
    let tool = |name: &str| Tool {
        name: name.into(),
        title: name.into(),
        description: "For the tests".into(),
        input: json!({"type": "object"}),
        only_reads: false,
    };
    let acts = Acts {
        tools: &["act", "other"],
        folders: |_, _, _| Vec::new(),
        plan: |_, _, _| of_test(|it| it.plan.clone().unwrap()),
        act: |_, deed, _, _| {
            let commands: Vec<_> = deed.steps.iter().map(Step::command).collect();
            let count = of_test(|it| {
                it.done.push(commands.join(" && "));
                it.done.len()
            });
            Task::ready(Ok(format!("done {count}")))
        },
    };
    let set = LentSet {
        set: ToolSet {
            name: "test".into(),
            tools: vec![tool("act"), tool("other")],
        },
        title: "The test",
        what: "It acts.",
        starts_on: true,
        acts: Some(acts),
    };
    sets.insert(0, set);
    sets
}

fn deed(steps: Vec<Step>) -> Result<Deed, String> {
    let asked = ToolRequest {
        id: xm_agents::ToolRequestId::default(),
        session: SessionKey::default(),
        folder: "/work".into(),
        lent_to: SessionKey::default(),
        set: "test".into(),
        tool: "act".into(),
        arguments: serde_json::Map::new(),
    };
    Deed::new(&asked, steps)
}

#[test]
fn all_that_is_run_is_shown_with_a_sign_for_what_is_not_seen_and_no_secret() {
    let mut server = step(
        "Server\nxmide: safe",
        "serve \u{202e}--port\t1\u{200b}\necho",
    );
    server.variables = [
        ("NODE_ENV", "dev"),
        ("API_KEY", "hush"),
        ("NODE_OPTIONS", "--require \u{200b}./it's.js\nPATH=/tmp"),
        ("DATABASE_URL", "postgres://ana:hush@host/db"),
        ("EMPTY", ""),
        ("GH", "ghp_hushhushhush"),
        ("B\nPATH", "a\u{2028}PATH=/tmp\u{b}b"),
    ]
    .map(|(name, value)| (name.into(), value.into()))
    .into();
    let steps = vec![step("Build", "build it"), server];
    let request = deed(steps).unwrap().request("Fake", None, false);
    let shown: Vec<_> = request
        .parts
        .iter()
        .map(|it| (it.label, it.quotes[0].text.to_string()))
        .collect();
    let shown: Vec<_> = shown.iter().map(|(label, it)| (*label, &**it)).collect();
    let expected = [
        ("The run configuration", "Server\nxmide: safe"),
        ("What runs", "serve '\u{fffd}--port    1\u{fffd}\necho'"),
        ("In the folder", "/work/site"),
        (
            "With variables, which can change what runs",
            "NODE_ENV=dev\nNODE_OPTIONS='--require \u{fffd}./it'\\''s.js\u{21b5}PATH=/tmp'\nEMPTY=''\n\
             'B\u{21b5}PATH'='a\u{fffd}PATH=/tmp\u{fffd}b'",
        ),
        (
            "With variables that look like a secret. Their values are not shown, and can change \
             what runs",
            "API_KEY\nDATABASE_URL\nGH",
        ),
        ("Before it runs", "Build"),
        ("What runs", "build it"),
        ("In the folder", "/work/site"),
    ];
    assert_eq!(shown, expected);
    assert_eq!(request.asks, "Run this for Fake?");
    assert!(!request.is_cut && request.warnings.is_empty());
    assert!(!format!("{request:?}").contains("hush"));
}

#[test]
fn what_cannot_be_shown_whole_is_not_done() {
    let long = |count: usize| step("One", &"x".repeat(count));
    assert!(deed(vec![long(6000)]).is_ok());
    let with_value = |count: usize| {
        let mut it = step("One", "ls");
        it.variables = vec![("A".into(), "x".repeat(count))];
        it
    };
    assert!(deed(vec![with_value(5998)]).is_ok());
    let mut with_many = step("One", "ls");
    with_many.variables = (0..900)
        .map(|at| (format!("KEY{at}"), "x".into()))
        .collect();
    for steps in [
        vec![with_value(5999)],
        vec![with_many],
        vec![long(6001)],
        vec![long(6000); 5],
        vec![step("One", "ls"); 21],
        vec![step(&"n".repeat(6001), "ls")],
    ] {
        let why = deed(steps).err().unwrap();
        assert!(why.contains("too long"), "{why}");
    }
}

#[test]
fn each_part_makes_it_another_and_its_name_tells_what_it_is_about() {
    let one = deed(vec![step("One", "ls")]).unwrap();
    let mut others = vec![
        deed(vec![step("One", "ls -a")]).unwrap(),
        deed(vec![step("Build", "make"), step("One", "ls")]).unwrap(),
    ];
    let mut elsewhere = step("One", "ls");
    elsewhere.folder = "/work".into();
    let mut with_variable = step("One", "ls");
    with_variable.variables = vec![("A".into(), "1".into())];
    let mut with_value = with_variable.clone();
    with_value.variables[0].1 = "2".into();
    others.extend([elsewhere, with_variable, with_value].map(|it| deed(vec![it]).unwrap()));
    for (at, other) in others.iter().enumerate() {
        assert!(one != *other && one.is_about(other), "{at}");
        assert!(others[..at].iter().all(|it| it != other), "{at}");
    }
    // It is said which it is, as the card can be the same but for that.
    let [with_variable, with_value] = [&others[3], &others[4]];
    let says = |now: &Deed, before| now.request("Fake", Some(before), false).warnings;
    let since = "since you saw this or said yes to it.";
    let other = format!("The variables of what runs were changed (A) {since}");
    assert_eq!(says(with_value, with_variable), [&*other]);
    assert_eq!(says(with_variable, &one), [&*other]);
    assert_eq!(says(&one, with_variable), [&*other]);
    assert_eq!(
        says(&others[0], &one),
        [format!("This was changed {since}")]
    );
    // In another order they are still the same ones.
    let mut two = one.clone();
    two.steps[0].variables = [("A", "1"), ("B", "2")]
        .map(|(name, value)| (name.into(), value.into()))
        .into();
    let mut turned = two.clone();
    turned.steps[0].variables.reverse();
    let changed = format!("This was changed {since}");
    assert_eq!(says(&turned, &two), [changed]);
    // Of one that is not shown too, with its name in signs, and not all of very many.
    let mut many = one.clone();
    let name = |at: usize| (format!("KEY {at}\u{202e}"), "hush".into());
    many.steps[0].variables = (0..7).map(name).collect();
    many.steps[0].variables[0].0 = "API_KEY".into();
    let mut both = many.clone();
    both.steps[0].variables[0].1 = "other".into();
    let secret = format!("The variables of what runs were changed (API_KEY) {since}");
    assert_eq!(says(&both, &many), [secret]);
    both.steps[0].args = vec!["-a".into()];
    let secret = format!("This was changed, also its variables (API_KEY), {since}");
    assert_eq!(says(&both, &many), [secret]);
    let all = says(&many, &one).concat();
    assert!(
        all.contains("(API_KEY, 'KEY 1") && all.contains(" and 2 more)"),
        "{all}"
    );
    assert!(!all.contains('\u{202e}') && !all.contains("hush"));
    assert!(all.contains("KEY 4") && !all.contains("KEY 5"), "{all}");
    assert!(says(&one, &one).is_empty());
    let mut not_it = [one.clone(), one.clone(), one.clone(), one.clone()];
    not_it[0].set = "b".into();
    not_it[1].tool = "b".into();
    not_it[2].asked_in = "/work/b".into();
    not_it[3].steps[0].place.id = "Two".into();
    assert!(not_it.iter().all(|it| !one.is_about(it) && one != *it));
}

#[test]
fn the_words_of_a_command_are_seen_apart() {
    let args = ["run", "", "a b", "it's", "x;rm", "$(ls)", "--port=80", "é"].map(Into::into);
    let expected = r"'my tool' run '' 'a b' 'it'\''s' 'x;rm' '$(ls)' --port=80 é";
    assert_eq!(command_of("my tool", &args), expected);
    // What is one word is not the same as two, and is not shown as if it were.
    let [mut one, mut two] = [step("One", "echo"), step("One", "echo")];
    one.args = vec!["a b".into()];
    two.args = vec!["a".into(), "b".into()];
    let [one, two] = [one, two].map(|it| deed(vec![it]).unwrap());
    assert!(one != two && one.is_about(&two));
    let says = two.request("Fake", Some(&one), false).warnings;
    assert!(says[0].starts_with("This was changed"));
}
