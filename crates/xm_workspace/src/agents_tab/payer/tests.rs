use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use gpui::{KeyDownEvent, TestAppContext};
use xm_agents::ProviderKind;
use xm_project::{
    AcceptedProvider, AgentOptions, ApiKind, KeptAgentOptions, KeySent, ModelProvider,
};

use super::super::connectors::tests::{Page, program};
use super::super::providers::ProvidersChanged;
use super::super::tests::click;
use super::choose::{in_words, without_key_in_words};
use super::*;
use crate::agents::tests::{agent, key, remove_machine, wait_for_the_look};
use crate::{Agents, CloseActiveTab, Workspace};

const ADDRESS: &str = "https://a.example/v1";
const LOCAL: &str = "http://localhost:11434";
const STRANGER: &str = " This is not the address of Anthropic or OpenAI: whoever answers there gets the key, \
                        and all that you and the agent write.";
const WRONG: &str = "agents-payer-wrong";
const PROBLEM: &str = "agents-payer-problem";
const NOT_KNOWN: &str = "agents-payer-not-known";
const NONE: &str = "agents-payer-none";
const VARIABLES: &str = "agents-payer-variables";
const COPIED: &str = "agents-payer-copied";

fn named(name: &str, kinds: &[ApiKind]) -> ModelProvider {
    ModelProvider {
        name: name.into(),
        key: Some(KeySent::Bearer),
        half_saved: false,
        key_saved: None,
        model: None,
        ways: kinds.iter().map(|it| (*it, ADDRESS.into())).collect(),
    }
}

fn work() -> ModelProvider {
    named("Work", &[ApiKind::Anthropic])
}

/// The page of an agent on a machine with these, and their ids.
fn open<'a>(
    name: &str,
    all: &[ModelProvider],
    cx: &'a mut TestAppContext,
) -> (Page<'a>, Vec<String>) {
    let mut page = Page::new(&format!("payer-{name}"), &[], cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    let kept = page.providers();
    let ids = all.iter().map(|it| kept.add(it).unwrap()).collect();
    look_again(&mut page);
    (page, ids)
}

fn look_again(page: &mut Page) {
    click("agents-look-again", page.cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    wait_for_the_look(&agents, page.cx);
}

/// Whether it is drawn, and not only was.
fn is_drawn_now(page: &mut Page, selector: &'static str) -> bool {
    let widths = [1100.0, 1050.0, 1000.0].map(|width| {
        page.cx.simulate_resize(gpui::size(px(width), px(3000.0)));
        page.cx.run_until_parked();
        page.cx.debug_bounds(selector).map(|it| it.size.width)
    });
    let [first, second, third] = widths;
    third.is_some() && first != second && second != third && first != third
}

/// How each line is drawn.
fn states(page: &mut Page) -> Vec<&'static str> {
    let is_there = |page: &mut Page, at: usize, state: &str| {
        is_drawn_now(page, format!("agents-payer-{at}-{state}").leak())
    };
    let state = |page: &mut Page, at: usize| {
        let all = ["on", "off", "none"];
        all.into_iter().find(|it| is_there(page, at, it))
    };
    (0..).map_while(|at| state(page, at)).collect()
}

/// What the file of the agent says.
fn chosen(page: &Page) -> (Option<String>, Option<AcceptedProvider>) {
    let kept = KeptAgentOptions::new(&page.folder.join("sessions"));
    let its = kept.read("acme", "one").unwrap();
    (its.provider, its.accepted)
}

fn accepted(page: &mut Page, id: &str) -> Option<AcceptedProvider> {
    let in_variables = page.tab.read_with(page.cx, |_, cx| {
        Agents::takes_in_variables(&key("acme", "one"), cx)
    });
    offered(&page.providers().read(id).unwrap(), in_variables).ok()
}

fn is_asked(page: &mut Page) -> bool {
    page.cx.run_until_parked();
    let workspace = page.tab.read_with(page.cx, |tab, _| tab.workspace.clone());
    let is_asked = |it: &Workspace, _: &_| it.ssh_question.is_some();
    workspace.read_with(page.cx, is_asked).unwrap()
}

/// Answers the question, once it was there for a moment.
fn answer(page: &mut Page, button: &'static str) {
    assert!(is_asked(page));
    let half_second = Duration::from_millis(500);
    page.cx.executor().advance_clock(half_second);
    click(button, page.cx);
    assert!(!is_asked(page));
}

fn says(page: &mut Page, kinds: &[ProviderKind]) {
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let folder = page.folder.clone();
    agents.update(page.cx, |it, cx| {
        let started = it.launch(&key("acme", "one"), &folder).unwrap();
        it.set_takes_providers(&key("acme", "one"), &started, kinds.to_vec(), cx);
    });
    page.cx.run_until_parked();
}

fn has_keyboard(page: &mut Page) -> bool {
    let tab = page.tab.clone();
    tab.update_in(page.cx, |tab, window, _| tab.payer.focus.is_focused(window))
}

fn hold(page: &mut Page, key: &str) {
    for _ in 0..30 {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        page.cx.simulate_event(KeyDownEvent {
            keystroke,
            is_held: true,
        });
        let moment = Duration::from_millis(50);
        page.cx.executor().advance_clock(moment);
        page.cx.run_until_parked();
    }
}

#[gpui::test]
fn a_key_is_chosen_by_a_click_that_says_yes_and_goes_at_once(cx: &mut TestAppContext) {
    let (mut page, ids) = open("choose", &[work()], cx);
    assert_eq!(states(&mut page), ["on", "off"]);
    assert!(!is_drawn_now(&mut page, COPIED) && !is_drawn_now(&mut page, WRONG));
    let tab = page.tab.clone();
    tab.update(page.cx, |tab, cx| {
        tab.choose_payer(Some(ids[0].clone()), cx);
        tab.choose_payer(Some(ids[0].clone()), cx);
    });
    assert!(is_asked(&mut page));
    // Asked once, and nothing is chosen until it is answered: not by a key, nor by a click that was
    // meant for what was there before.
    click("ssh-yes", page.cx);
    for key in ["enter", "space", "y"] {
        page.cx.simulate_keystrokes(key);
        hold(&mut page, key);
    }
    assert!(is_asked(&mut page));
    assert_eq!(chosen(&page), (None, None));
    answer(&mut page, "ssh-no");
    assert_eq!(chosen(&page), (None, None));
    assert_eq!(states(&mut page), ["on", "off"]);

    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    let yes = (Some(ids[0].clone()), accepted(&mut page, &ids[0]));
    assert!(yes.1.as_ref().is_some_and(|it| it.address == ADDRESS));
    assert_eq!(chosen(&page), yes);
    assert_eq!(states(&mut page), ["off", "on"]);
    assert!(is_drawn_now(&mut page, COPIED) && !is_drawn_now(&mut page, WRONG));
    // It is asked once, as long as it is the same.
    click("agents-payer-1-on", page.cx);
    assert!(!is_asked(&mut page));
    assert_eq!(chosen(&page), yes);

    click("agents-payer-0-off", page.cx);
    assert!(!is_asked(&mut page));
    assert_eq!(chosen(&page), (None, None));
    assert_eq!(states(&mut page), ["on", "off"]);
    // The chats that it paid go on with it.
    let kept = KeptAgentOptions::new(&page.folder.join("sessions"));
    let before = kept.read("acme", "one").unwrap();
    assert_eq!(before.accepted_of(&ids[0]).cloned(), yes.1);
    // Nobody looked at the key.
    assert!(page.memory.take_asked().is_empty());
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_question_says_who_pays_and_who_can_read_the_key(cx: &mut TestAppContext) {
    let (mut page, ids) = open("words", &[named("Wo\u{202e}rk", &[ApiKind::Anthropic])], cx);
    let one = shown_name("O\u{202e}ne");
    let accepted = accepted(&mut page, &ids[0]).unwrap();
    let words = in_words(&one, "Wo\u{202e}rk", &accepted, false, false);
    let key = shown_name("Wo\u{202e}rk");
    assert_eq!(
        words.text.to_string(),
        format!(
            "New chats with {one} use the key {key} at {ADDRESS}. Whoever owns the key pays for each \
             use.{STRANGER}\n\nYour subscription is not used in them. {one} and all it runs can read \
             the key."
        )
    );
    assert!(words.is_for_good && !words.text.contains('\u{202e}'));
    let words = in_words(&one, "Wo\u{202e}rk", &accepted, true, false);
    assert_eq!(
        words.text.to_string(),
        format!(
            "Your next chat with {one} uses the key {key} at {ADDRESS}. Whoever owns the key pays for \
             each use.{STRANGER}\n\nYour subscription is not used in it. {one} and all it runs can read the \
             key. You are not asked again for this key when you choose it for a chat with this agent."
        )
    );
    // Of the service itself there is nothing to say, unless there is another beside it.
    let own = "https://api.anthropic.com";
    for (address, is_said) in [
        (own.to_owned(), false),
        (format!("{own} or https://api.openai.com/v1"), false),
        ("https://api.anthropic.com.evil.example".into(), true),
        ("https://api.anthropic.com:8443".into(), true),
    ] {
        let offered = AcceptedProvider {
            address: address.clone(),
            key_saved: None,
            in_variables: false,
        };
        let text = in_words(&one, "Work", &offered, false, false).text;
        assert!(text.contains(&*address), "{text}");
        assert_eq!(text.contains(STRANGER), is_said, "{text}");
        let two = AcceptedProvider {
            address: format!("{own} or {address}"),
            key_saved: None,
            in_variables: false,
        };
        let text = in_words(&one, "Work", &two, false, false).text;
        let is_one = text.contains(" Not all of these are of Anthropic or OpenAI: whoever");
        assert_eq!(
            (is_one, text.contains(STRANGER)),
            (is_said, false),
            "{text}"
        );
    }
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_without_a_key_is_asked_about_as_what_it_is(cx: &mut TestAppContext) {
    let mut local = work();
    (local.key, local.ways) = (None, [(ApiKind::Anthropic, LOCAL.into())].into());
    let (mut page, ids) = open("local", &[local], cx);
    let words = page.tab.read_with(page.cx, |tab, cx| {
        let agent = tab.shown(cx).unwrap().0;
        tab.payers(&agent, cx).remove(1).words
    });
    let pays = "It has no key: nothing is paid here, but what answers there can send it on.";
    assert_eq!(words, [format!("Anthropic, at {LOCAL}. {pays}")]);
    let accepted = accepted(&mut page, &ids[0]).unwrap();
    let expected = |uses: &str, it: &str| {
        format!(
            "{uses} the provider Work at {LOCAL}, on this computer. It has no key.\n\nAny program here \
             can answer there, and send on what you and the agent write: xmide does not know which one \
             does, nor whether One works with it as it is told. Your subscription is not to be used in {it}."
        )
    };
    let words = |is_for_one| {
        without_key_in_words("One", "Work", &accepted, is_for_one)
            .text
            .to_string()
    };
    assert_eq!(words(false), expected("New chats with One use", "them"));
    assert_eq!(words(true), expected("Your next chat with One uses", "it"));
    click("agents-payer-1-off", page.cx);
    let workspace = page.tab.read_with(page.cx, |tab, _| tab.workspace.clone());
    let said = |it: &Workspace, _: &_| it.ssh_question_shown().unwrap().0.to_string();
    let said = workspace.read_with(page.cx, said).unwrap();
    assert!(
        said.contains("It has no key.") && !said.contains("can read the key"),
        "{said}"
    );
    answer(&mut page, "ssh-yes");
    assert_eq!(chosen(&page), (Some(ids[0].clone()), Some(accepted)));
    remove_machine(&page.folder);
}

#[gpui::test]
fn of_several_addresses_the_page_says_which_one_it_gets(cx: &mut TestAppContext) {
    let mut both = work();
    let other = "https://b.example".to_owned();
    both.ways.insert(ApiKind::OpenaiResponses, other);
    let (mut page, _) = open("several", &[both], cx);
    let words = |page: &mut Page| {
        page.tab.read_with(page.cx, |tab, cx| {
            let agent = tab.shown(cx).unwrap().0;
            tab.payers(&agent, cx).remove(1).words
        })
    };
    let pays = "Whoever owns the key pays for each use.";
    let anthropic = format!("Anthropic, at {ADDRESS}");
    let all = format!("{anthropic}; or OpenAI, at https://b.example. {pays}");
    // Until it has run, nobody knows.
    assert_eq!(words(&mut page), [&*all]);
    says(&mut page, &[ProviderKind::Anthropic]);
    assert_eq!(words(&mut page), [format!("{anthropic}. {pays}")]);
    says(&mut page, &[ProviderKind::OpenAi]);
    let openai = format!("OpenAI, at https://b.example. {pays}");
    assert_eq!(words(&mut page), [openai]);
    assert_eq!(states(&mut page), ["on", "off"]);
    says(&mut page, &[]);
    assert_eq!(words(&mut page)[0], all);
    remove_machine(&page.folder);
}

#[gpui::test]
fn it_is_asked_again_when_the_key_or_the_address_is_another(cx: &mut TestAppContext) {
    let (mut page, ids) = open("again", &[work()], cx);
    let id = &ids[0];
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    let other = ModelProvider {
        ways: [(ApiKind::Anthropic, "https://b.example".into())].into(),
        ..work()
    };
    // Another name is still the same key, also if its file is put back or touched.
    let named = named("Firm", &[ApiKind::Anthropic]);
    page.providers().write(id, &work(), &named).unwrap();
    look_again(&mut page);
    assert!(!is_drawn_now(&mut page, WRONG));
    let mut was = named;
    for now in [work().with_new_key(), other] {
        let before = chosen(&page);
        page.providers().write(id, &was, &now).unwrap();
        was = now;
        look_again(&mut page);
        assert!(is_drawn_now(&mut page, WRONG));
        assert_eq!(states(&mut page), ["off", "on"]);
        click("agents-payer-1-on", page.cx);
        answer(&mut page, "ssh-no");
        assert_eq!(chosen(&page), before);
        assert!(is_drawn_now(&mut page, WRONG));
        click("agents-payer-1-on", page.cx);
        answer(&mut page, "ssh-yes");
        assert_eq!(chosen(&page), (Some(id.clone()), accepted(&mut page, id)));
        assert_ne!(chosen(&page), before);
        assert!(!is_drawn_now(&mut page, WRONG));
    }
    // What changed since the page read it is asked as it is now, and what changes while it is asked
    // was not said yes to.
    click("agents-payer-0-off", page.cx);
    let of_now = work().with_new_key();
    page.providers().write(id, &was, &of_now).unwrap();
    click("agents-payer-1-off", page.cx);
    let asked = accepted(&mut page, id);
    assert!(is_asked(&mut page));
    page.providers().write(id, &of_now, &work()).unwrap();
    answer(&mut page, "ssh-yes");
    assert_eq!(chosen(&page), (Some(id.clone()), asked));
    assert!(is_drawn_now(&mut page, WRONG));
    remove_machine(&page.folder);
}

#[gpui::test]
fn what_another_xmide_chose_is_what_the_page_starts_from(cx: &mut TestAppContext) {
    let (mut page, ids) = open("other-xmide", &[work()], cx);
    let files = KeptAgentOptions::new(&page.folder.join("sessions"));
    let its = AgentOptions {
        provider: Some(ids[0].clone()),
        accepted: accepted(&mut page, &ids[0]),
        ..AgentOptions::default()
    };
    files.write("acme", "one", &its).unwrap();
    // Not known here yet: the page says that it is paid by the account, and it is chosen again.
    click("agents-payer-0-on", page.cx);
    assert_eq!(chosen(&page), (None, None));
    files.write("acme", "one", &its).unwrap();
    let tab = page.tab.clone();
    tab.update(page.cx, AgentsTab::read_kept::<KeptProviders>);
    assert_eq!(states(&mut page), ["off", "on"]);
    assert!(!is_drawn_now(&mut page, WRONG));
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_copy_is_asked_for_itself(cx: &mut TestAppContext) {
    let (mut page, ids) = open("copy", &[work()], cx);
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    let its = chosen(&page);
    click("agent-duplicate", page.cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    wait_for_the_look(&agents, page.cx);
    let copy = page.tab.read_with(page.cx, |tab, _| tab.chosen.clone());
    let copy = copy.unwrap();
    assert!(copy.is_own() && is_drawn_now(&mut page, WRONG));
    let of_copy = |page: &mut Page| {
        agents.read_with(page.cx, |it, _| {
            (
                it.provider(&copy).map(str::to_owned),
                it.accepted(&copy).cloned(),
            )
        })
    };
    assert_eq!(of_copy(&mut page), (Some(ids[0].clone()), None));
    let wrong = page.tab.read_with(page.cx, |tab, cx| {
        let rows = tab.payers(&tab.shown(cx).unwrap().0, cx);
        rows[1].wrong.clone().unwrap()
    });
    assert!(wrong.starts_with("You did not say yet"), "{wrong}");
    click("agents-payer-1-on", page.cx);
    answer(&mut page, "ssh-yes");
    assert_eq!(of_copy(&mut page), its);
    assert!(!is_drawn_now(&mut page, WRONG));
    click("agents-payer-0-off", page.cx);
    assert_eq!(of_copy(&mut page), (None, None));
    assert_eq!(chosen(&page), its);
    remove_machine(&page.folder);
}

#[gpui::test]
fn only_what_the_agent_takes_can_be_chosen_once_it_said_that(cx: &mut TestAppContext) {
    // It is not on this computer.
    let mut no_key = named("None", &[ApiKind::Anthropic]);
    no_key.key = None;
    let all = [
        work(),
        named("Other", &[ApiKind::OpenaiResponses]),
        named("Both", &[ApiKind::Anthropic, ApiKind::OpenaiResponses]),
        named("Chat", &[ApiKind::OpenaiChat]),
        no_key,
    ];
    let (mut page, ids) = open("kinds", &all, cx);
    // One with an address for each is for any that takes one of them.
    let unusable = ["off", "none", "none"];
    let with = |first: [&'static str; 3]| [first, unusable].concat();
    assert_eq!(states(&mut page), with(["on", "off", "off"]));
    assert!(is_drawn_now(&mut page, NOT_KNOWN));
    says(&mut page, &[ProviderKind::Anthropic]);
    assert_eq!(states(&mut page), with(["on", "off", "none"]));
    assert!(!is_drawn_now(&mut page, NOT_KNOWN));
    click("agents-payer-2-none", page.cx);
    click("agents-payer-5-none", page.cx);
    assert!(!is_asked(&mut page));

    // One that is chosen stays in sight, with why no chat starts.
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    // What it takes is still known.
    assert!(!is_drawn_now(&mut page, NOT_KNOWN));
    says(&mut page, &[ProviderKind::OpenAi]);
    assert_eq!(states(&mut page), with(["off", "on", "off"]));
    assert!(is_drawn_now(&mut page, WRONG));
    click("agents-payer-1-on", page.cx);
    assert!(!is_asked(&mut page));
    says(&mut page, &[]);
    assert!(states(&mut page).starts_with(&["off", "on", "none"]));
    assert_eq!(chosen(&page).0.as_ref(), Some(&ids[0]));
    click("agents-payer-0-off", page.cx);
    assert!(is_drawn_now(&mut page, NONE) && states(&mut page).is_empty());
    remove_machine(&page.folder);
}

fn in_variables(page: &mut Page) {
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let named = |model: Option<&str>| xm_agents::KindVariables {
        address: "ONE_URL".into(),
        key: "ONE_KEY".into(),
        bearer_key: None,
        model: model.map(Into::into),
        env: Default::default(),
    };
    let its = xm_agents::ProviderVariables {
        kinds: vec![
            (ProviderKind::Anthropic, named(None)),
            (ProviderKind::OpenAiChat, named(Some("ONE_MODEL"))),
        ],
        without: vec!["ONE_HEADERS".into()],
    };
    agents.update(page.cx, |it, cx| {
        it.pretend_variables(&key("acme", "one"), its);
        cx.notify();
    });
    page.cx.run_until_parked();
}

/// They were not told what is weaker then.
#[gpui::test]
fn who_said_yes_before_the_key_went_in_variables_is_asked_again(cx: &mut TestAppContext) {
    let (mut page, ids) = open("weaker", &[work()], cx);
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    assert!(!chosen(&page).1.unwrap().in_variables && !is_drawn_now(&mut page, WRONG));
    in_variables(&mut page);
    assert!(is_drawn_now(&mut page, WRONG));
    let wrong = page.tab.read_with(page.cx, |tab, cx| {
        let agent = tab.shown(cx).unwrap().0;
        tab.payers(&agent, cx).remove(1).wrong.unwrap()
    });
    assert!(
        wrong.starts_with("The agent is given it in a variable by now"),
        "{wrong}"
    );
    click("agents-payer-1-on", page.cx);
    answer(&mut page, "ssh-yes");
    let yes = chosen(&page);
    assert!(yes.1.as_ref().unwrap().in_variables && !is_drawn_now(&mut page, WRONG));
    // That one is a yes to the protocol too.
    says(&mut page, &[ProviderKind::Anthropic]);
    assert!(!is_drawn_now(&mut page, WRONG));
    assert_eq!(yes.0, Some(ids[0].clone()));
    remove_machine(&page.folder);
}

#[gpui::test]
fn what_an_agent_takes_in_variables_is_known_before_it_ran(cx: &mut TestAppContext) {
    let told = ModelProvider {
        model: Some("small-1".into()),
        ..named("Told", &[ApiKind::OpenaiChat])
    };
    let all = [
        work(),
        named("Other", &[ApiKind::OpenaiResponses]),
        named("Chat", &[ApiKind::OpenaiChat]),
        told,
    ];
    let (mut page, ids) = open("variables", &all, cx);
    assert!(!is_drawn_now(&mut page, VARIABLES));
    in_variables(&mut page);
    let known = ["on", "off", "none", "none", "off"];
    assert_eq!(states(&mut page), known);
    assert!(is_drawn_now(&mut page, VARIABLES) && !is_drawn_now(&mut page, NOT_KNOWN));
    let words = |page: &mut Page, at: usize| {
        page.tab.read_with(page.cx, |tab, cx| {
            let agent = tab.shown(cx).unwrap().0;
            tab.payers(&agent, cx).remove(at).words
        })
    };
    // Of no use to it are two, for another reason each.
    let other = words(&mut page, 2).pop().unwrap();
    assert_eq!(
        other,
        "The agent takes no key of this kind, says its plugin."
    );
    let no_model = words(&mut page, 3).pop().unwrap();
    assert!(
        no_model.starts_with("The agent has to be told a model"),
        "{no_model}"
    );
    let its = "OpenAI (Chat Completions), at https://a.example/v1, with the model small-1. ";
    assert!(
        words(&mut page, 4)[0].starts_with(its),
        "{:?}",
        words(&mut page, 4)
    );
    click("agents-payer-3-none", page.cx);
    assert!(!is_asked(&mut page));
    // It ran, and says nothing of the protocol: it is as before.
    says(&mut page, &[]);
    assert_eq!(states(&mut page), known);
    click("agents-payer-4-off", page.cx);
    let workspace = page.tab.read_with(page.cx, |tab, _| tab.workspace.clone());
    let said = |it: &Workspace, _: &_| it.ssh_question_shown().unwrap().0.to_string();
    let said = workspace.read_with(page.cx, said).unwrap();
    assert!(
        said.contains(
            "Your subscription is not to be used in them. one and all it runs can read the key. It gets \
             the key in a variable, which every program"
        ) && said.contains("or those of a project, may have it go elsewhere"),
        "{said}"
    );
    answer(&mut page, "ssh-yes");
    assert_eq!(
        chosen(&page),
        (Some(ids[3].clone()), accepted(&mut page, &ids[3]))
    );
    // Once it takes one through the protocol that alone counts, and its plugin is behind.
    says(&mut page, &[ProviderKind::OpenAi]);
    assert_eq!(states(&mut page), ["off", "none", "off", "none", "on"]);
    assert!(!is_drawn_now(&mut page, VARIABLES) && is_drawn_now(&mut page, WRONG));
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_is_gone_or_cannot_be_read_can_only_be_left(cx: &mut TestAppContext) {
    let (mut page, ids) = open("gone", &[work(), named("Other", &[ApiKind::Anthropic])], cx);
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    let (id, kept) = (&ids[0], page.providers());
    std::fs::write(kept.file(id), "wrong").unwrap();
    look_again(&mut page);
    assert_eq!(states(&mut page), ["off", "on", "off"]);
    assert!(is_drawn_now(&mut page, WRONG));
    click("agents-payer-1-on", page.cx);
    assert!(!is_asked(&mut page));

    std::fs::remove_file(kept.file(id)).unwrap();
    look_again(&mut page);
    assert_eq!(states(&mut page), ["off", "off", "on"]);
    assert!(is_drawn_now(&mut page, WRONG));
    click("agents-payer-2-on", page.cx);
    assert!(!is_asked(&mut page));
    assert_eq!(chosen(&page).0.as_ref(), Some(id));

    // Removed since the page read it.
    std::fs::remove_file(kept.file(&ids[1])).unwrap();
    click("agents-payer-1-off", page.cx);
    assert!(!is_asked(&mut page));
    assert!(is_drawn_now(&mut page, PROBLEM));
    assert_eq!(chosen(&page).0.as_ref(), Some(id));
    assert_eq!(states(&mut page), ["off", "on"]);
    click("agents-payer-0-off", page.cx);
    assert_eq!(chosen(&page), (None, None));
    assert!(is_drawn_now(&mut page, NONE) && !is_drawn_now(&mut page, PROBLEM));
    // An agent that takes none has nothing to say of it.
    says(&mut page, &[]);
    assert!(!is_drawn_now(&mut page, NONE));
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_is_being_saved_or_is_for_no_agent_says_so_and_its_page_is_a_click_away(
    cx: &mut TestAppContext,
) {
    let (mut page, ids) = open("half", &[work()], cx);
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    let half = ModelProvider {
        half_saved: true,
        ..work()
    };
    let older = named("Work", &[ApiKind::OpenaiChat]);
    let mut was = work();
    for (now, why) in [
        (
            half,
            "It is being saved, or a save of it did not end: then type its key again",
        ),
        (older, "It has no address of a kind that agents take"),
    ] {
        page.providers().write(&ids[0], &was, &now).unwrap();
        was = now;
        // As the form does it: without a click the page knows.
        page.cx.update(|_, cx| cx.set_global(ProvidersChanged));
        assert_eq!(states(&mut page), ["off", "on"]);
        assert!(is_drawn_now(&mut page, WRONG));
        let words = page.tab.read_with(page.cx, |tab, cx| {
            let rows = tab.payers(&tab.shown(cx).unwrap().0, cx);
            rows[1].words.concat()
        });
        assert!(words.starts_with(why), "{words}");
        click("agents-payer-1-on", page.cx);
        assert!(!is_asked(&mut page));
    }
    for is_with_some in [true, false] {
        if !is_with_some {
            page.providers().remove(&ids[0], &Ok(was.clone())).unwrap();
            look_again(&mut page);
            click("agents-payer-0-off", page.cx);
            assert!(is_drawn_now(&mut page, NONE));
        }
        click("agents-payer-all", page.cx);
        let is_open = |tab: &AgentsTab, _: &_| tab.providers.list.is_open;
        assert!(page.tab.read_with(page.cx, is_open));
        let drawn = if is_with_some { "agents-payer" } else { NONE };
        assert!(!is_drawn_now(&mut page, drawn));
        click("agents-providers-close", page.cx);
        assert!(is_drawn_now(&mut page, drawn));
    }
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_keys_come_from_the_connectors_and_ask_but_do_not_answer(cx: &mut TestAppContext) {
    let (mut page, _) = open("keys", &[work()], cx);
    page.kept.add(&program("github", &[])).unwrap();
    look_again(&mut page);
    click("agents-given-0-on", page.cx);
    page.cx.simulate_keystrokes("down");
    assert!(has_keyboard(&mut page));
    page.cx.simulate_keystrokes("up");
    assert!(!has_keyboard(&mut page));
    page.cx.simulate_keystrokes("down down");
    hold(&mut page, "enter");
    assert!(!is_asked(&mut page));
    page.cx.simulate_keystrokes("enter");
    assert!(is_asked(&mut page));
    page.cx.simulate_keystrokes("enter");
    assert!(is_asked(&mut page) && chosen(&page).0.is_none());
    answer(&mut page, "ssh-yes");
    assert_eq!(states(&mut page), ["off", "on"]);
    let tab = page.tab.clone();
    tab.update_in(page.cx, |tab, window, _| tab.payer.focus.focus(window));
    page.cx.simulate_keystrokes("up space");
    assert_eq!(states(&mut page), ["on", "off"]);

    // Without connectors they come from the tools.
    let kept = page.kept.all();
    for (id, its) in kept {
        page.kept.remove_unchanged(&id, &its).unwrap();
    }
    look_again(&mut page);
    tab.update_in(page.cx, |tab, window, cx| tab.go_to_given(window, cx));
    page.cx.run_until_parked();
    assert!(has_keyboard(&mut page));
    // It is not left where nothing is drawn. The page reads them by itself, without a click.
    for (id, its) in page.providers().all() {
        page.providers().remove(&id, &its).unwrap();
    }
    tab.update(page.cx, AgentsTab::read_kept::<KeptProviders>);
    page.cx.run_until_parked();
    assert!(!has_keyboard(&mut page));
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_answer_is_for_the_agent_that_was_asked_about(cx: &mut TestAppContext) {
    let (mut page, ids) = open("other", &[work()], cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    agents.update(page.cx, |it, cx| it.register(agent("acme", "two"), cx));
    wait_for_the_look(&agents, page.cx);
    click("agents-payer-1-off", page.cx);
    assert!(is_asked(&mut page));
    let other = key("acme", "two");
    let tab = page.tab.clone();
    tab.update(page.cx, |tab, cx| tab.choose(other.clone(), cx));
    answer(&mut page, "ssh-yes");
    assert_eq!(chosen(&page).0.as_ref(), Some(&ids[0]));
    assert_eq!(states(&mut page), ["on", "off"]);
    let of_other = agents.read_with(page.cx, |it, _| it.provider(&other).map(str::to_owned));
    assert_eq!(of_other, None);
    // It cannot be written what the user said yes to, or that they chose the other: that is said,
    // and what was is still so.
    tab.update(page.cx, |tab, cx| tab.choose(key("acme", "one"), cx));
    click("agents-payer-0-off", page.cx);
    let folder = page.folder.join("sessions/agents");
    let only_read = |is: bool| {
        let mode = if is { 0o500 } else { 0o700 };
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    only_read(true);
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    assert!(is_drawn_now(&mut page, PROBLEM));
    assert_eq!(states(&mut page), ["on", "off"]);
    // Of this agent alone.
    tab.update(page.cx, |tab, cx| tab.choose(other.clone(), cx));
    assert!(!is_drawn_now(&mut page, PROBLEM));
    tab.update(page.cx, |tab, cx| tab.choose(key("acme", "one"), cx));
    only_read(false);
    click("agents-payer-1-off", page.cx);
    answer(&mut page, "ssh-yes");
    assert!(!is_drawn_now(&mut page, PROBLEM));
    only_read(true);
    click("agents-payer-0-off", page.cx);
    assert!(is_drawn_now(&mut page, PROBLEM));
    assert_eq!(states(&mut page), ["off", "on"]);
    only_read(false);
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_yes_counts_also_if_the_tab_is_closed_before_it(cx: &mut TestAppContext) {
    let (mut page, ids) = open("closed", &[work()], cx);
    click("agents-payer-1-off", page.cx);
    assert!(is_asked(&mut page));
    let Page {
        folder, tab, cx, ..
    } = page;
    let closed = tab.downgrade();
    drop(tab);
    cx.dispatch_action(CloseActiveTab);
    cx.run_until_parked();
    assert!(closed.upgrade().is_none());
    let half_second = Duration::from_millis(500);
    cx.executor().advance_clock(half_second);
    click("ssh-yes", cx);
    let kept = KeptAgentOptions::new(&folder.join("sessions"));
    let its = kept.read("acme", "one").unwrap();
    assert_eq!(its.provider.as_ref(), Some(&ids[0]));
    assert!(its.accepted.is_some());
    remove_machine(&folder);
}
