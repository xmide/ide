use gpui::{TestAppContext, px, size};

use super::*;
use crate::agents_tab::roles::tests::{MINE, REVIEWER, Room, SITE, declared};

/// What the form has of what a template gives.
fn filled(room: &mut Room, form: &gpui::Entity<RoleTab>) -> [String; 3] {
    let parts = [Part::Name, Part::Description, Part::Instructions];
    parts.map(|part| room.text(form, part))
}

fn given(title: &str) -> [String; 3] {
    let mut all = RoleTemplate::all().iter();
    let its = all.find(|it| it.title == title).unwrap();
    [&its.name, &its.description, &its.instructions].map(Clone::clone)
}

#[gpui::test]
fn a_role_starts_from_a_template_with_the_keyboard_and_is_written_when_it_is_saved(
    cx: &mut TestAppContext,
) {
    let mut room = Room::new("role-template", declared(), &[], cx);
    let form = room.open(None);
    // It is before the name, which has the keyboard.
    room.cx.simulate_keystrokes("shift-tab right");
    assert_eq!(filled(&mut room, &form), given("Architecture"));
    room.cx.simulate_keystrokes("left left left");
    room.cx.run_until_parked();
    assert_eq!(filled(&mut room, &form), given("Review"));
    assert_eq!(room.titles().last().unwrap(), "New Role: reviewer (site)");
    assert!(room.is_modified(&form) && !room.is_there(SITE));

    room.click("role-LookOver");
    let (said, text) = room.review(&form).unwrap();
    let [name, what, how] = given("Review");
    // Nothing of what it may do is in it.
    let start = format!("---\nname: {name}\ndescription: \"{what}\"\n---\n");
    assert_eq!(
        text.replace('"', ""),
        format!("{start}{how}\n").replace('"', "")
    );
    assert!(
        said.contains("will be made") && !room.is_there(SITE),
        "{said}"
    );
    room.click("role-Write");
    assert_eq!(room.read(&format!("{SITE}/reviewer.md")), text);
    // It is one that is there now: a template would change it.
    assert!(form.read_with(room.cx, |it, _| it.templates().is_none()));
}

#[gpui::test]
fn a_template_does_not_take_what_was_typed(cx: &mut TestAppContext) {
    let mut room = Room::new("role-template-typed", declared(), &[], cx);
    let form = room.open(None);
    room.type_in("role-field-Description", "Mine");
    room.click("role-Template-5");
    let [name, _, how] = given("Review");
    assert_eq!(filled(&mut room, &form), [name, "Mine".into(), how]);
    // What was changed in it is typed too.
    room.type_in("role-field-Instructions", "Look.");
    room.click("role-Template-2");
    let backend = given("Backend")[0].clone();
    let now = [backend, "Mine".into(), "Look.".into()];
    assert_eq!(filled(&mut room, &form), now);
    room.click("role-Template-0");
    let now = [String::new(), "Mine".into(), "Look.".into()];
    assert_eq!(filled(&mut room, &form), now);
    // With nothing typed there is nothing to save, nor to ask about.
    for field in ["role-field-Description", "role-field-Instructions"] {
        room.type_in(field, "");
    }
    room.click("role-Template-3");
    assert_eq!(filled(&mut room, &form), given("UI"));
    room.click("role-Template-0");
    assert!(!room.is_modified(&form));

    // Nor what is the same as a template has: the arrows go through all of them.
    room.type_in("role-field-Name", "reviewer");
    room.cx
        .simulate_keystrokes("shift-tab left left left left left left");
    room.cx.run_until_parked();
    let [_, what, how] = given("Architecture");
    let now = ["reviewer".into(), what, how.clone()];
    assert_eq!(filled(&mut room, &form), now);
    // One letter makes it theirs, until it is taken back.
    room.click("role-field-Instructions");
    room.cx.simulate_input("X");
    room.click("role-Template-2");
    assert!(room.text(&form, Part::Instructions).contains('X'));
    room.click("role-field-Instructions");
    room.cx.simulate_keystrokes("cmd-z");
    room.cx.run_until_parked();
    assert_eq!(room.text(&form, Part::Instructions), how);
    room.click("role-Template-4");
    assert_eq!(room.text(&form, Part::Instructions), given("QA")[2]);
    // What a template took the place of comes back too.
    room.click("role-field-Instructions");
    room.cx.simulate_keystrokes("cmd-z");
    room.cx.run_until_parked();
    assert_eq!(room.text(&form, Part::Instructions), how);
}

#[gpui::test]
fn a_name_that_is_there_is_not_written_over(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let mut room = Room::new("role-template-taken", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(None);
    room.click("role-Template-5");
    room.click("role-LookOver");
    // Before it is shown.
    assert!(room.review(&form).is_none());
    assert!(room.problem(&form).contains("Give it another name"));
    // Also one that came meanwhile.
    room.type_in("role-field-Name", "other");
    room.click("role-LookOver");
    room.put(&format!("{SITE}/other.md"), REVIEWER);
    room.click("role-Write");
    assert!(room.problem(&form).contains("Give it another name"));
    assert_eq!(room.read(&format!("{SITE}/other.md")), REVIEWER);
    room.type_in("role-field-Name", "reviewer");
    assert_eq!(room.read(&path), REVIEWER);
    assert_eq!(filled(&mut room, &form), given("Review"));
}

#[gpui::test]
fn only_a_new_role_has_templates_and_all_are_in_a_narrow_tab(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-template-new", declared(), &[(&path, REVIEWER)], cx);
    room.open(Some(&path));
    assert!(!room.is_drawn("role-Template-0"));
    room.click("role-Duplicate");
    room.form();
    assert!(!room.is_drawn("role-Template-0"));
    room.open(None);
    room.cx.simulate_resize(size(px(560.0), px(700.0)));
    room.cx.run_until_parked();
    let last = room.cx.debug_bounds("role-Template-6").unwrap();
    let field = room.cx.debug_bounds("role-field-Name").unwrap();
    assert!(last.right() <= field.right() && last.bottom() < field.top());
}

/// In TOML the instructions are in a key, and an agent can have no description.
#[test]
fn a_template_is_written_as_each_agent_has_its_roles() {
    use xm_agents::{RoleFile, RoleFormat, RoleValue};
    let mut rules = declared().roles.unwrap();
    for format in [RoleFormat::Markdown, RoleFormat::Toml] {
        rules.format = format;
        rules.instructions_key = (format == RoleFormat::Toml).then_some("how".into());
        for it in RoleTemplate::all() {
            let text = |it: &str| RoleValue::Text(it.to_owned());
            let what = [("description".to_owned(), text(&it.description))];
            let file = rules.new_role(&it.name, &what, &it.instructions).unwrap();
            let again = RoleFile::parse(file.text().into(), format).unwrap();
            assert_eq!(again.value("name"), Some(&text(&it.name)));
            assert_eq!(again.value("description"), Some(&what[0].1));
            match again.value("how") {
                Some(how) => assert_eq!(how, &text(&it.instructions)),
                None => assert_eq!(again.body(), Some(&*it.instructions)),
            }
        }
    }
}
