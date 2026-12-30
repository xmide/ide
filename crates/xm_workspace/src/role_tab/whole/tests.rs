use std::fs;

use gpui::TestAppContext;

use super::*;
use crate::agent_roles::tests::next_look;
use crate::agents_tab::roles::tests::{MINE, REVIEWER, Room, declared};
use crate::role_tab::Part;

#[gpui::test]
fn a_role_is_duplicated_and_gets_another_name(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-copy", declared(), &[(&path, REVIEWER)], cx);
    room.open(Some(&path));
    room.click("role-Duplicate");
    let copy = room.form();
    assert!(room.is_modified(&copy) && room.is_drawn("role-others"));
    // It has the comments and what is not in the form.
    room.type_in("role-field-Name", "reviewer");
    room.click("role-LookOver");
    assert!(room.review(&copy).is_none());
    assert!(room.problem(&copy).contains("Give it another name"));
    room.type_in("role-field-Name", "second");
    room.click("role-LookOver");
    let second = REVIEWER.replace("name: reviewer", "name: second");
    assert_eq!(room.review(&copy).unwrap().1, second);
    room.click("role-Write");
    assert!(room.problem(&copy).is_empty());
    assert_eq!(room.read(&path), REVIEWER);
    assert_eq!(room.read(&format!("{MINE}/second.md")), second);

    // The file goes along with the key, so another one cannot have that name.
    room.type_in("role-field-Name", "reviewer");
    room.click("role-LookOver");
    assert!(room.problem(&copy).contains("Give it another name"));
    // What another has only in its key is said.
    room.put(&format!("{MINE}/x.md"), "---\nname: fourth\n---\n");
    next_look(room.cx);
    room.type_in("role-field-Name", "fourth");
    room.click("role-LookOver");
    assert!(room.is_drawn("role-warning"));
    assert_eq!(room.warnings(&copy), 1);
    room.click("role-Back");
    room.type_in("role-field-Name", "third");
    room.click("role-LookOver");
    assert_eq!(room.warnings(&copy), 0);
    let said = room.review(&copy).unwrap().0;
    assert!(said.contains("gets another name") && !said.contains("still"));
    room.click("role-Write");
    let third = REVIEWER.replace("name: reviewer", "name: third");
    assert_eq!(room.read(&format!("{MINE}/third.md")), third);
    assert!(!room.is_there(&format!("{MINE}/second.md")));
    assert_eq!(room.titles().last().unwrap(), "Role: third");
    // One whose file has another name keeps that, which is said.
    let other = room.open(Some(&format!("{MINE}/x.md")));
    room.type_in("role-field-Name", "fifth");
    room.click("role-LookOver");
    let said = room.review(&other).unwrap().0;
    assert!(
        said.contains("\nIts file is still x.md: an agent"),
        "{said}"
    );
}

#[gpui::test]
fn removing_says_what_it_does_and_asks(cx: &mut TestAppContext) {
    let [one, two, link] = ["one", "two", "link"].map(|it| format!("{MINE}/{it}.md"));
    let files = [
        (&*one, "---\nname: one\n---\n"),
        (&*two, "---\nname: two\n---\n"),
    ];
    let mut room = Room::new("role-remove", declared(), &files, cx);
    room.put("home/real.md", "---\nname: link\n---\n");
    let real = room.folder.0.join("home/real.md");
    std::os::unix::fs::symlink(real, room.folder.0.join(&link)).unwrap();
    let count = room.titles().len();
    let mut remove = |path: &str, trash: Option<ToTrash>, answer: &str| {
        let form = room.open(Some(path));
        form.update(room.cx, |it, _| it.whole.to_trash = trash);
        room.click("role-Remove");
        let (_, detail) = room.cx.pending_prompt().unwrap();
        room.cx.simulate_prompt_answer(answer);
        room.cx.run_until_parked();
        (detail, room.is_there(path), room.titles().len() - count)
    };
    // One of its own: that of the system is never used here.
    let trash: ToTrash = |path| fs::rename(path, path.with_extension("trash"));
    let (detail, is_there, tabs) = remove(&one, Some(trash), "Cancel");
    assert!(detail.contains("goes to the Trash"), "{detail}");
    assert_eq!((is_there, tabs), (true, 1));
    let (_, is_there, tabs) = remove(&one, Some(trash), "Remove");
    assert_eq!((is_there, tabs), (false, 0));
    let (detail, is_there, _) = remove(&two, None, "Remove");
    assert!(
        detail.contains("cannot be put back") && !is_there,
        "{detail}"
    );
    let (detail, is_there, _) = remove(&link, Some(trash), "Remove");
    assert!(detail.contains("only the link") && !is_there, "{detail}");
    assert!(room.is_there("home/real.md") && room.is_there(&format!("{MINE}/one.trash")));
}

#[gpui::test]
fn what_was_typed_is_not_forgotten_when_it_is_copied_or_removed(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-whole", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    room.press("role-Remove", 1, false);
    room.wait();
    room.press("role-Remove", 1, true);
    assert!(!room.cx.has_pending_prompt(), "for what was there before");
    let detail = |room: &mut Room| {
        room.click("role-Remove");
        let (_, detail) = room.cx.pending_prompt().unwrap();
        room.cx.simulate_prompt_answer("Cancel");
        room.cx.run_until_parked();
        detail
    };
    assert!(!detail(&mut room).contains("What you typed"));
    room.type_in("role-field-Description", "Other");
    assert!(detail(&mut room).ends_with("What you typed here and did not save is lost."));
    room.click("role-Duplicate");
    let copy = room.form();
    assert_ne!(copy, form);
    assert_eq!(room.text(&copy, Part::Description), "Reviews it");
    // Over the buttons, where the other warnings are.
    let note = room.cx.debug_bounds("role-note").unwrap();
    assert!(note.bottom() <= room.cx.debug_bounds("role-LookOver").unwrap().top());
    assert_eq!(room.titles().last().unwrap(), "New Role: reviewer-copy");
    // Its name is selected.
    room.cx.simulate_input("qa");
    assert_eq!(room.text(&copy, Part::Name), "qa");
    assert_eq!(room.titles().last().unwrap(), "New Role: qa");
}

#[test]
fn enter_removes_only_what_can_be_put_back() {
    assert_eq!(buttons(RoleRemoval::ToTrash), ["Remove", "Cancel"]);
    for how in [RoleRemoval::ForGood, RoleRemoval::LinkOnly] {
        assert_eq!(buttons(how), ["Cancel", "Remove"]);
    }
}
