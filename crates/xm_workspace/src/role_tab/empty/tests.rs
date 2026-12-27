use gpui::TestAppContext;

use super::*;
use crate::DeclaredAgent;
use crate::agents_tab::roles::tests::{MINE, Room, declared};

const READS: &str = "---\nname: a\ndescription: x\ntools: [Read]\n---\nLook.\n";

fn agent(its: Option<EmptyTools>) -> DeclaredAgent {
    let mut agent = declared();
    agent.roles.as_mut().unwrap().keys.empty_tools = its;
    agent
}

/// What is said over what will be written, and what is warned of.
fn over(room: &mut Room, form: &gpui::Entity<RoleTab>) -> (String, Vec<String>) {
    form.read_with(room.cx, |it, _| {
        let review = it.review.as_ref().expect("nothing is shown");
        (review.said.clone(), review.warnings.clone())
    })
}

#[test]
fn only_a_list_with_nothing_in_it_gives_what_the_agent_says() {
    let (all, none) = (Some(EmptyTools::AllTools), Some(EmptyTools::NoTools));
    let text = |it: &str| RoleValue::Text(it.into());
    let list = |names: &[&str]| RoleValue::List(names.iter().map(|it| text(it)).collect());
    let unknown = Some(None);
    for (value, with_none) in [
        (list(&[]), Some(none)),
        // For an agent these can be as no list.
        (RoleValue::Empty, unknown),
        (text(""), unknown),
        (text(" , "), unknown),
        (list(&["Read"]), None),
        (text("Read"), None),
        (RoleValue::Table(Vec::new()), None),
    ] {
        let given = |its| given_by(agent(its).roles.as_ref().unwrap(), &value);
        assert_eq!(given(none), with_none, "{value:?}");
        assert_eq!(given(all), with_none.map(|_| all), "{value:?}");
        assert_eq!(given(None), with_none.map(|_| None), "{value:?}");
    }
}

#[gpui::test]
fn an_empty_list_that_gives_all_tools_is_not_written(cx: &mut TestAppContext) {
    let path = format!("{MINE}/a.md");
    let its = agent(Some(EmptyTools::AllTools));
    let mut room = Room::new("role-empty-all", its, &[(&path, READS)], cx);
    let form = room.open(Some(&path));
    assert!(!room.is_drawn("role-all-tools"));
    room.click("role-field-Tools");
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.cx.run_until_parked();
    assert!(room.is_drawn("role-all-tools"), "said before it is saved");
    // Neither with the button nor when the tab is closed.
    room.click("role-LookOver");
    let problem = room.problem(&form);
    assert!(problem.contains("gives this role ALL"), "{problem}");
    room.cx.simulate_keystrokes("cmd-w");
    room.cx.simulate_prompt_answer("Save");
    room.cx.run_until_parked();
    assert_eq!(room.review(&form), None);
    assert!(room.is_modified(&form));
    assert_eq!(room.read(&path), READS);
    // Spaces and lines with nothing are no names.
    room.type_in("role-field-Tools", " ");
    room.cx.simulate_keystrokes("enter");
    room.click("role-LookOver");
    assert!(room.problem(&form).contains("gives this role ALL"));
    assert_eq!(room.review(&form), None);
    // All of them is another choice, and that is said too.
    room.click("role-Tools-0");
    room.click("role-LookOver");
    assert_eq!(room.warnings(&form), 1);
    room.click("role-Write");
    assert_eq!(room.read(&path), READS.replace("tools: [Read]\n", ""));

    // Nor in a new one.
    let form = room.open(None);
    room.type_in("role-field-Name", "b");
    room.click("role-Tools-1");
    room.click("role-LookOver");
    assert!(room.problem(&form).contains("gives this role ALL"));
    room.type_in("role-field-Tools", "Read");
    room.click("role-LookOver");
    assert_eq!(room.warnings(&form), 0);
}

#[gpui::test]
fn a_role_that_has_an_empty_list_already_is_told_of_it(cx: &mut TestAppContext) {
    let path = format!("{MINE}/a.md");
    let its = READS.replace("[Read]", "[]");
    let all = agent(Some(EmptyTools::AllTools));
    let mut room = Room::new("role-empty-there", all, &[(&path, &its)], cx);
    let form = room.open(Some(&path));
    assert!(room.is_drawn("role-all-tools"), "when it is opened");
    // What the user did not touch does not keep the rest from being saved.
    room.type_in("role-field-Description", "Other");
    room.click("role-LookOver");
    let (_, warnings) = over(&mut room, &form);
    assert_eq!(warnings, [said(Some(EmptyTools::AllTools), "one")]);
    room.click("role-Write");
    assert_eq!(
        room.read(&path),
        its.replace("description: x", "description: Other")
    );
}

/// Takes the only tool out of a role and writes it: what the form had said of it, and what was said
/// over the file.
fn emptied(
    name: &str,
    its: Option<EmptyTools>,
    cx: &mut TestAppContext,
) -> (Option<Option<EmptyTools>>, (String, Vec<String>)) {
    let path = format!("{MINE}/a.md");
    let mut room = Room::new(name, agent(its), &[(&path, READS)], cx);
    let form = room.open(Some(&path));
    let in_form = |room: &mut Room| form.read_with(room.cx, |it, cx| it.empty_tools(cx));
    assert_eq!(in_form(&mut room), None);
    room.type_in("role-field-Tools", "");
    let said = in_form(&mut room);
    room.click("role-LookOver");
    let over = over(&mut room, &form);
    room.click("role-Write");
    assert_eq!(room.read(&path), READS.replace("[Read]", "[]"));
    assert!(!room.is_drawn("role-all-tools"));
    (said, over)
}

#[gpui::test]
fn an_empty_list_that_gives_none_is_written_and_said(cx: &mut TestAppContext) {
    let none = Some(EmptyTools::NoTools);
    let (in_form, (over, warnings)) = emptied("role-empty-none", none, cx);
    assert_eq!(in_form, Some(none));
    assert!(
        over.contains("none of its own tools. It may still get some, as from other keys"),
        "{over}"
    );
    assert_eq!(warnings, [""; 0]);
}

#[gpui::test]
fn an_empty_list_of_which_nothing_is_known_is_written_with_a_warning(cx: &mut TestAppContext) {
    let (in_form, (over, warnings)) = emptied("role-empty-unknown", None, cx);
    assert_eq!(in_form, Some(None));
    assert!(!over.contains("tools"), "{over}");
    assert_eq!(warnings, [said(None, "one")]);
    assert!(warnings[0].contains("is not known"), "{warnings:?}");
}

#[gpui::test]
fn a_key_with_nothing_after_it_is_not_said_to_give_none(cx: &mut TestAppContext) {
    let path = format!("{MINE}/a.md");
    let none = Some(EmptyTools::NoTools);
    let its = READS.replace(" [Read]", "");
    let mut room = Room::new("role-empty-key", agent(none), &[(&path, &its)], cx);
    let form = room.open(Some(&path));
    let in_form = |room: &mut Room| form.read_with(room.cx, |it, cx| it.empty_tools(cx));
    assert_eq!(in_form(&mut room), Some(None));
    // What is typed over it is written as a list, also when it has no name.
    room.type_in("role-field-Tools", " ");
    assert_eq!(in_form(&mut room), Some(none));
    room.click("role-LookOver");
    assert_eq!(over(&mut room, &form).1, [""; 0]);
    room.click("role-Write");
    assert_eq!(room.read(&path), READS.replace("[Read]", "[]"));
}

#[gpui::test]
fn nothing_is_written_if_the_plugin_says_another_word_meanwhile(cx: &mut TestAppContext) {
    let path = format!("{MINE}/a.md");
    let none = agent(Some(EmptyTools::NoTools));
    let mut room = Room::new("role-empty-word", none, &[(&path, READS)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Tools", "");
    room.click("role-LookOver");
    assert!(over(&mut room, &form).0.contains("none of its own"));
    let agents = room.cx.update(|_, cx| crate::Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        it.unregister_owner("acme", cx);
        it.register(agent(Some(EmptyTools::AllTools)), cx);
    });
    room.cx.run_until_parked();
    room.click("role-Write");
    assert_eq!(room.read(&path), READS);
    let problem = room.problem(&form);
    assert!(problem.contains("changed meanwhile"), "{problem}");
    // Saved again, it is said why.
    room.click("role-LookOver");
    assert!(room.problem(&form).contains("gives this role ALL"));
    assert_eq!(room.review(&form), None);
}
